@0 = internal constant [4 x i8] c"0_r\00"
@array0 = internal constant [2 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr)]
@array1 = internal constant [2 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_3 = alloca i64
  %var_10 = alloca i64
  %var_12 = alloca i64
  %var_23 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  store i64 0, ptr %var_3
  br label %block_1
block_1:
  %var_4 = load i64, ptr %var_3
  %var_5 = icmp slt i64 %var_4, 2
  br i1 %var_5, label %block_2, label %block_3
block_2:
  %var_56 = load i64, ptr %var_3
  %var_57_offset_chk = icmp slt i64 %var_56, 0
  %var_57_offset = select i1 %var_57_offset_chk, i64 1, i64 0
  %var_57 = getelementptr [2 x ptr], ptr @array0, i64 %var_57_offset, i64 %var_56
  %var_6 = load ptr, ptr %var_57
  call void @X(ptr %var_6)
  %var_9 = add i64 %var_56, 1
  store i64 %var_9, ptr %var_3
  br label %block_1
block_3:
  store i64 0, ptr %var_10
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  store i64 0, ptr %var_12
  br label %block_4
block_4:
  %var_13 = load i64, ptr %var_12
  %var_14 = icmp slt i64 %var_13, 2
  br i1 %var_14, label %block_5, label %block_6
block_5:
  %var_48 = load i64, ptr %var_12
  %var_49_offset_chk = icmp slt i64 %var_48, 0
  %var_49_offset = select i1 %var_49_offset_chk, i64 1, i64 0
  %var_49 = getelementptr [2 x ptr], ptr @array1, i64 %var_49_offset, i64 %var_48
  %var_15 = load ptr, ptr %var_49
  %var_50 = load i64, ptr %var_10
  %var_17 = shl i64 %var_50, 1
  store i64 %var_17, ptr %var_10
  %var_19 = call zeroext i1 @__quantum__rt__read_result(ptr %var_15)
  br i1 %var_19, label %block_7, label %block_9
block_6:
  store i64 0, ptr %var_23
  br label %block_8
block_7:
  %var_54 = load i64, ptr %var_10
  %var_21 = add i64 %var_54, 1
  store i64 %var_21, ptr %var_10
  br label %block_9
block_8:
  %var_24 = load i64, ptr %var_23
  %var_25 = icmp slt i64 %var_24, 2
  br i1 %var_25, label %block_10, label %block_11
block_9:
  %var_52 = load i64, ptr %var_12
  %var_22 = add i64 %var_52, 1
  store i64 %var_22, ptr %var_12
  br label %block_4
block_10:
  %var_45 = load i64, ptr %var_23
  %var_46_offset_chk = icmp slt i64 %var_45, 0
  %var_46_offset = select i1 %var_46_offset_chk, i64 1, i64 0
  %var_46 = getelementptr [2 x ptr], ptr @array0, i64 %var_46_offset, i64 %var_45
  %var_26 = load ptr, ptr %var_46
  call void @Reset(ptr %var_26)
  %var_29 = add i64 %var_45, 1
  store i64 %var_29, ptr %var_23
  br label %block_8
block_11:
  %var_30 = load i64, ptr %var_10
  %var_31 = icmp eq i64 %var_30, 0
  br i1 %var_31, label %block_12, label %block_13
block_12:
  call void @ApplyGlobalPhase(double -1.5707963267948966)
  br label %block_14
block_13:
  %var_33 = load i64, ptr %var_10
  %var_34 = icmp eq i64 %var_33, 1
  br i1 %var_34, label %block_15, label %block_16
block_14:
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @0)
  ret i64 0
block_15:
  call void @Ry(double 3.141592653589793, ptr inttoptr (i64 2 to ptr))
  br label %block_17
block_16:
  %var_39 = load i64, ptr %var_10
  %var_40 = icmp eq i64 %var_39, 2
  br i1 %var_40, label %block_18, label %block_19
block_17:
  br label %block_14
block_18:
  call void @Rz(double 3.141592653589793, ptr inttoptr (i64 2 to ptr))
  br label %block_20
block_19:
  call void @Rx(double 3.141592653589793, ptr inttoptr (i64 2 to ptr))
  br label %block_20
block_20:
  br label %block_17
}

declare void @__quantum__rt__initialize(ptr)

define internal void @X(ptr %var_8) {
block_21:
  call void @__quantum__qis__x__body(ptr %var_8)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

declare void @__quantum__qis__m__body(ptr, ptr) #1

declare zeroext i1 @__quantum__rt__read_result(ptr) #2

define internal void @Reset(ptr %var_28) {
block_22:
  call void @__quantum__qis__reset__body(ptr %var_28)
  ret void
}

declare void @__quantum__qis__reset__body(ptr) #1

define internal void @ApplyGlobalPhase(double %var_32) {
block_23:
  ret void
}

define internal void @Ry(double %var_35, ptr %var_36) {
block_24:
  call void @__quantum__qis__ry__body(double %var_35, ptr %var_36)
  ret void
}

declare void @__quantum__qis__ry__body(double, ptr)

define internal void @Rz(double %var_41, ptr %var_42) {
block_25:
  call void @__quantum__qis__rz__body(double %var_41, ptr %var_42)
  ret void
}

declare void @__quantum__qis__rz__body(double, ptr)

define internal void @Rx(double %var_45, ptr %var_46) {
block_26:
  call void @__quantum__qis__rx__body(double %var_45, ptr %var_46)
  ret void
}

declare void @__quantum__qis__rx__body(double, ptr)

declare void @__quantum__qis__mresetz__body(ptr, ptr) #1

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="3" "required_num_results"="3" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
